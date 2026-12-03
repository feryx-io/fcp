from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.pstn_account_info import PstnAccountInfo
  from ..models.pstn_account_view import PstnAccountView
  from ..models.pstn_connection_view import PstnConnectionView





T = TypeVar("T", bound="PstnCheckResult")



@_attrs_define
class PstnCheckResult:
    """ What a check came to.

        Attributes:
            account (PstnAccountView): An account as the API shows it: never its credentials.
            info (None | PstnAccountInfo | Unset):
            connection (None | PstnConnectionView | Unset):
     """

    account: PstnAccountView
    info: None | PstnAccountInfo | Unset = UNSET
    connection: None | PstnConnectionView | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.pstn_account_info import PstnAccountInfo # noqa: PLC0415
        from ..models.pstn_account_view import PstnAccountView # noqa: PLC0415
        from ..models.pstn_connection_view import PstnConnectionView # noqa: PLC0415
        account = self.account.to_dict()

        info: dict[str, Any] | None | Unset
        if isinstance(self.info, Unset):
            info = UNSET
        elif isinstance(self.info, PstnAccountInfo):
            info = self.info.to_dict()
        else:
            info = self.info

        connection: dict[str, Any] | None | Unset
        if isinstance(self.connection, Unset):
            connection = UNSET
        elif isinstance(self.connection, PstnConnectionView):
            connection = self.connection.to_dict()
        else:
            connection = self.connection


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "account": account,
        })
        if info is not UNSET:
            field_dict["info"] = info
        if connection is not UNSET:
            field_dict["connection"] = connection

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.pstn_account_info import PstnAccountInfo # noqa: PLC0415
        from ..models.pstn_account_view import PstnAccountView # noqa: PLC0415
        from ..models.pstn_connection_view import PstnConnectionView # noqa: PLC0415
        d = dict(src_dict)
        account = PstnAccountView.from_dict(d.pop("account"))




        def _parse_info(data: object) -> None | PstnAccountInfo | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                info_type_0 = PstnAccountInfo.from_dict(data)



                return info_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | PstnAccountInfo | Unset, data)

        info = _parse_info(d.pop("info", UNSET))


        def _parse_connection(data: object) -> None | PstnConnectionView | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                connection_type_0 = PstnConnectionView.from_dict(data)



                return connection_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | PstnConnectionView | Unset, data)

        connection = _parse_connection(d.pop("connection", UNSET))


        pstn_check_result = cls(
            account=account,
            info=info,
            connection=connection,
        )


        pstn_check_result.additional_properties = d
        return pstn_check_result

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
