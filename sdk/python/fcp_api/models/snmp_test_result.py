from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="SnmpTestResult")



@_attrs_define
class SnmpTestResult:
    """ What a test trap came to.

        Attributes:
            sent (bool): The trap left this admin (a trap), or the manager answered (an
                inform).
            acknowledged (bool): An inform's answer came; always false for a trap, which is never
                answered.
            attempts (int): How many times an inform was sent.
            engine_id (str): The engine ID the trap came from, in hex: a v3 manager configures
                the user for it.
            error (None | str | Unset): Why it was not sent or answered.
            address (None | str | Unset): The address the destination's host resolved to.
            node (None | str | Unset): The node it was sent from, when one was asked; none for this admin.
     """

    sent: bool
    acknowledged: bool
    attempts: int
    engine_id: str
    error: None | str | Unset = UNSET
    address: None | str | Unset = UNSET
    node: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        sent = self.sent

        acknowledged = self.acknowledged

        attempts = self.attempts

        engine_id = self.engine_id

        error: None | str | Unset
        if isinstance(self.error, Unset):
            error = UNSET
        else:
            error = self.error

        address: None | str | Unset
        if isinstance(self.address, Unset):
            address = UNSET
        else:
            address = self.address

        node: None | str | Unset
        if isinstance(self.node, Unset):
            node = UNSET
        else:
            node = self.node


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "sent": sent,
            "acknowledged": acknowledged,
            "attempts": attempts,
            "engine_id": engine_id,
        })
        if error is not UNSET:
            field_dict["error"] = error
        if address is not UNSET:
            field_dict["address"] = address
        if node is not UNSET:
            field_dict["node"] = node

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        sent = d.pop("sent")

        acknowledged = d.pop("acknowledged")

        attempts = d.pop("attempts")

        engine_id = d.pop("engine_id")

        def _parse_error(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        error = _parse_error(d.pop("error", UNSET))


        def _parse_address(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        address = _parse_address(d.pop("address", UNSET))


        def _parse_node(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        node = _parse_node(d.pop("node", UNSET))


        snmp_test_result = cls(
            sent=sent,
            acknowledged=acknowledged,
            attempts=attempts,
            engine_id=engine_id,
            error=error,
            address=address,
            node=node,
        )


        snmp_test_result.additional_properties = d
        return snmp_test_result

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
