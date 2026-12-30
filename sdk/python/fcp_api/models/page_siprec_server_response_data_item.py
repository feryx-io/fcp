from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.siprec_srtp import SiprecSrtp
from ..types import UNSET, Unset
from typing import cast
import datetime

if TYPE_CHECKING:
  from ..models.siprec_probe_response import SiprecProbeResponse





T = TypeVar("T", bound="PageSiprecServerResponseDataItem")



@_attrs_define
class PageSiprecServerResponseDataItem:
    """ A recording server as the API shows it.

        Attributes:
            id (str):
            name (str):
            uri (str): `sip:` or `sips:`.
            enabled (bool):
            priority (int): Lower is tried first.
            required (bool): A call recorded to SIPREC ends when no server takes it.
            srtp (SiprecSrtp): SRTP to a recording server (`docs/SIPREC.md` §2.2, Q6).
            offered (bool): A platform server tenants' calls may be recorded to, after their own
                servers. Always false on a tenant's server.
            has_password (bool): A password is kept (it is never returned).
            probes (list[SiprecProbeResponse]): What each node's OPTIONS to it last found (`docs/SIPREC.md` §4.5),
                on a list.
            created_at (datetime.datetime):
            updated_at (datetime.datetime):
            username (None | str | Unset): The digest account's username, when the server challenges.
     """

    id: str
    name: str
    uri: str
    enabled: bool
    priority: int
    required: bool
    srtp: SiprecSrtp
    offered: bool
    has_password: bool
    probes: list[SiprecProbeResponse]
    created_at: datetime.datetime
    updated_at: datetime.datetime
    username: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.siprec_probe_response import SiprecProbeResponse # noqa: PLC0415
        id = self.id

        name = self.name

        uri = self.uri

        enabled = self.enabled

        priority = self.priority

        required = self.required

        srtp = self.srtp.value

        offered = self.offered

        has_password = self.has_password

        probes = []
        for probes_item_data in self.probes:
            probes_item = probes_item_data.to_dict()
            probes.append(probes_item)



        created_at = self.created_at.isoformat()

        updated_at = self.updated_at.isoformat()

        username: None | str | Unset
        if isinstance(self.username, Unset):
            username = UNSET
        else:
            username = self.username


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "name": name,
            "uri": uri,
            "enabled": enabled,
            "priority": priority,
            "required": required,
            "srtp": srtp,
            "offered": offered,
            "has_password": has_password,
            "probes": probes,
            "created_at": created_at,
            "updated_at": updated_at,
        })
        if username is not UNSET:
            field_dict["username"] = username

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.siprec_probe_response import SiprecProbeResponse # noqa: PLC0415
        d = dict(src_dict)
        id = d.pop("id")

        name = d.pop("name")

        uri = d.pop("uri")

        enabled = d.pop("enabled")

        priority = d.pop("priority")

        required = d.pop("required")

        srtp = SiprecSrtp(d.pop("srtp"))




        offered = d.pop("offered")

        has_password = d.pop("has_password")

        probes = []
        _probes = d.pop("probes")
        for probes_item_data in (_probes):
            probes_item = SiprecProbeResponse.from_dict(probes_item_data)



            probes.append(probes_item)


        created_at = datetime.datetime.fromisoformat(d.pop("created_at"))




        updated_at = datetime.datetime.fromisoformat(d.pop("updated_at"))




        def _parse_username(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        username = _parse_username(d.pop("username", UNSET))


        page_siprec_server_response_data_item = cls(
            id=id,
            name=name,
            uri=uri,
            enabled=enabled,
            priority=priority,
            required=required,
            srtp=srtp,
            offered=offered,
            has_password=has_password,
            probes=probes,
            created_at=created_at,
            updated_at=updated_at,
            username=username,
        )


        page_siprec_server_response_data_item.additional_properties = d
        return page_siprec_server_response_data_item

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
