from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.snmp_notify import SnmpNotify
from ..models.snmp_version import SnmpVersion
from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.snmp_filter import SnmpFilter
  from ..models.snmp_user_view import SnmpUserView





T = TypeVar("T", bound="PageSnmpDestinationViewDataItem")



@_attrs_define
class PageSnmpDestinationViewDataItem:
    """ A destination as the API shows it: everything but its secrets.

        Attributes:
            id (str):
            name (str):
            host (str):
            port (int):
            version (SnmpVersion): The SNMP version a destination is spoken to in.
            has_community (bool): A community is kept (v2c); it is never returned.
            notify (SnmpNotify): Whether a destination is sent traps or informs.
            timeout_ms (int):
            retries (int):
            filter_ (SnmpFilter): What a destination is sent (`docs/SNMP.md` §2.6). Empty, the default:
                every alarm and every typed notification, and the generic notification
                for every event outside the quiet families (call, media, registration,
                presence, line, sip, ivr, flow).
            rate_per_sec (int):
            burst (int):
            enabled (bool):
            created_at (str):
            updated_at (str):
            user (None | SnmpUserView | Unset):
            updated_by (None | str | Unset):
     """

    id: str
    name: str
    host: str
    port: int
    version: SnmpVersion
    has_community: bool
    notify: SnmpNotify
    timeout_ms: int
    retries: int
    filter_: SnmpFilter
    rate_per_sec: int
    burst: int
    enabled: bool
    created_at: str
    updated_at: str
    user: None | SnmpUserView | Unset = UNSET
    updated_by: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.snmp_filter import SnmpFilter # noqa: PLC0415
        from ..models.snmp_user_view import SnmpUserView # noqa: PLC0415
        id = self.id

        name = self.name

        host = self.host

        port = self.port

        version = self.version.value

        has_community = self.has_community

        notify = self.notify.value

        timeout_ms = self.timeout_ms

        retries = self.retries

        filter_ = self.filter_.to_dict()

        rate_per_sec = self.rate_per_sec

        burst = self.burst

        enabled = self.enabled

        created_at = self.created_at

        updated_at = self.updated_at

        user: dict[str, Any] | None | Unset
        if isinstance(self.user, Unset):
            user = UNSET
        elif isinstance(self.user, SnmpUserView):
            user = self.user.to_dict()
        else:
            user = self.user

        updated_by: None | str | Unset
        if isinstance(self.updated_by, Unset):
            updated_by = UNSET
        else:
            updated_by = self.updated_by


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "name": name,
            "host": host,
            "port": port,
            "version": version,
            "has_community": has_community,
            "notify": notify,
            "timeout_ms": timeout_ms,
            "retries": retries,
            "filter": filter_,
            "rate_per_sec": rate_per_sec,
            "burst": burst,
            "enabled": enabled,
            "created_at": created_at,
            "updated_at": updated_at,
        })
        if user is not UNSET:
            field_dict["user"] = user
        if updated_by is not UNSET:
            field_dict["updated_by"] = updated_by

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.snmp_filter import SnmpFilter # noqa: PLC0415
        from ..models.snmp_user_view import SnmpUserView # noqa: PLC0415
        d = dict(src_dict)
        id = d.pop("id")

        name = d.pop("name")

        host = d.pop("host")

        port = d.pop("port")

        version = SnmpVersion(d.pop("version"))




        has_community = d.pop("has_community")

        notify = SnmpNotify(d.pop("notify"))




        timeout_ms = d.pop("timeout_ms")

        retries = d.pop("retries")

        filter_ = SnmpFilter.from_dict(d.pop("filter"))




        rate_per_sec = d.pop("rate_per_sec")

        burst = d.pop("burst")

        enabled = d.pop("enabled")

        created_at = d.pop("created_at")

        updated_at = d.pop("updated_at")

        def _parse_user(data: object) -> None | SnmpUserView | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                user_type_0 = SnmpUserView.from_dict(data)



                return user_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | SnmpUserView | Unset, data)

        user = _parse_user(d.pop("user", UNSET))


        def _parse_updated_by(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        updated_by = _parse_updated_by(d.pop("updated_by", UNSET))


        page_snmp_destination_view_data_item = cls(
            id=id,
            name=name,
            host=host,
            port=port,
            version=version,
            has_community=has_community,
            notify=notify,
            timeout_ms=timeout_ms,
            retries=retries,
            filter_=filter_,
            rate_per_sec=rate_per_sec,
            burst=burst,
            enabled=enabled,
            created_at=created_at,
            updated_at=updated_at,
            user=user,
            updated_by=updated_by,
        )


        page_snmp_destination_view_data_item.additional_properties = d
        return page_snmp_destination_view_data_item

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
